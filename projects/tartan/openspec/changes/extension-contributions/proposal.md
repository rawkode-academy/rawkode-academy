# Proposal

## Why

Tartan's rule is that everything beyond file browsing comes from WebAssembly extensions, yet the web hardcodes Issues and Kanban and the host cannot tell what an extension shows or where. A review of the extension boundary found:

- `render(slot, ctx, props)` documents `slot-context.slot` as a catalogue slot such as `repo.tab`, but the host passes the contribution id (`issues`, `board`) and leaves `git-ref`, `path`, `entity` and `extra` empty.
- The `tartan-ui@1` vocabulary lives only in the Rust SDK; the limits it promises (500 nodes, 64 KiB, depth 16, safe links, no HTML) are not enforced — only `person` nodes are checked.
- Nothing reads `contributes.slots`; `when` and `role` are unused; Kanban renders an undeclared `board` slot and Issues an undeclared `issue` slot; actions are undeclared and `on-action` is a free-form string switch; any reader may render anything and any writer may post any action name.
- No spec covers slots, contributions or the UI vocabulary.

A new extension must be able to contribute UI with no web change, and the host must be able to check and authorize everything it is asked to render or run.

## What Changes

- **Slot catalogue.** The host defines `tartan-slots@1`: `repo.tab`, `repo.page`, `repo.overview.widget`, `repo.sidebar`, `entity.panel:<kind>`, `file.renderer:<glob>`, `file.decorator`, `change.panel`, `settings.repo`, `command`, and the reserved `org.dashboard.widget` and `org.nav`. Each slot fixes its placement, whether it opens a page or renders in place, the context its renders get and the least right it may declare.
- **Manifest contributions.** `contributes` gains `pages` (id, route, title, renderer), `slots` (slot, id, page or renderer, title, icon, badge, right), `actions` (id, right, input schema or `$ref` to a tool's input, invalidates, events) and `commands` (id, title, action, right). The forge checks them when it registers a package; **BREAKING** `when`, `label`, `route` and `role` on slot entries are refused, and `role` is dropped from tools (`access` already says read or write).
- **Rights at call time.** A render of a contribution whose right the caller lacks is refused (403); an action that is not declared is 404, one whose right the caller lacks 403, and a payload that does not fit the declared input 400.
- **WIT `tartan:ext@0.2.0`** (**BREAKING**). `slot-context` carries `slot` (catalogue name) and `contribution` (id) separately, plus `rights` and `route`; the host fills `git-ref`, `path` and `entity` where the slot provides them. `render(renderer, ctx, props)`; new `badges(ctx)` export for tab counts. `render` and `badges` may call other installations' read tools, read-only.
- **`tartan-ui@2`.** A JSON Schema (`sdk/tartan-ui.schema.json`) is the single source of truth; the SDK's builders are tested against it. The host enforces the limits, the node set (so no HTML), safe links, the six frozen tones, intents bound to declared actions and `query` nodes bound to the extension's read tools. New rich nodes: `board`, `propertyEditor`, `markdownEditor`, `diff`, `query`, `timeline`, `filterBar`, plus `select` and `checkbox` fields. Action results are `{v: 2, toast?, navigate?, render?, invalidate?}`.
- **Gateway.** `GET /-/api/orgs/{org}/repos/{repo}/contributions` returns the merged, rights-filtered contributions, actions and commands of the repository's enabled installations, with badge values. `render` and `actions` calls take a structured body (`props`/`payload` plus `route`, `ref`, `path`, `entity`, and the originating `contribution` for actions).
- **First-party extensions.** Issues contributes its list page (a `query` over `list` with a `filterBar`) and its issue page (`propertyEditor` and `markdownEditor` bound to `update`); Kanban's board page is a `board` node whose `onMove` is the declared `move` action; the fixture contributes a tab, an issue panel, an admin settings section and a command.

## Capabilities

### New Capabilities
- `extension-contributions`: the slot catalogue, manifest contributions and their checks, the contributions endpoint, rights per contribution and action, the render context, and `tartan-ui@2`.

### Modified Capabilities
- `extension-runtime`: the world is `tartan:ext@0.2.0`; `render` and `badges` run as read-only calls that may reach read tools.
- `extension-calls`: calls during `render` reach read tools only, instead of being refused.
- `extension-packages`: registration targets `tartan:ext@0.2.0` and checks contributions.

## Impact

- `wit/tartan.wit`; `tartan-extensions` (catalogue, manifest contributions, runtime `badges`); `tartan-forge` (extension actor: render, act, badges; UI checks); `tartan` gateway (contributions route, structured render/action bodies); the Rust SDK; Issues, Kanban and the fixture; docs.
- Every extension must be rebuilt against `tartan:ext@0.2.0`; nothing has been released, so package versions stay; a development forge that registered the old contents of `issues@0.7.0`, `kanban@0.4.0` or `tartan.fixture@0.1.0` refuses the new ones (`id@version` never changes) until its `.dev` state is deleted.
- The web keeps its hardcoded Issues and Kanban views until a follow-up change makes it render from the contributions endpoint; it uses only `tools` calls, whose shape is unchanged.
