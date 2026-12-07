# Design

## Context

Extensions install only on repositories (`typed-issue-properties-and-boards`, archived 2026-11-09). The world's `render` and `on-action` exports exist, and `crates/tartan-forge/src/actors/extension.rs` calls them, but the host passes the contribution id where the WIT promises a catalogue slot, leaves the rest of the context empty, checks only `person` nodes, and authorizes by route class alone: `render` is read and `actions` write (`crates/tartan/src/access.rs`). Manifests carry a `contributes.slots` entry nothing reads, with `when` and numeric `role` fields nothing evaluates. The web hardcodes Issues and Kanban and calls only their tools.

### Why "contributions" again

`typed-issue-properties-and-boards` removed *contributions* together with org installations: a repository's version-less configuration entry contributed **settings** to the org's installation of an extension, and the org actor folded them into that installation's configuration. It went because installations became repository-only, so there was no org installation to contribute to, and because the forge stopped adding anything to a configuration's evaluation.

This change reuses the word for something else: what a **package's manifest** contributes to the **UI** (the VS Code sense of `contributes`). It touches neither configuration nor reconciliation, adds no org installation and adds nothing to evaluation: contributions are fixed per package version, checked when the package is registered, and served for the repository the installation is on. The org slots (`org.dashboard.widget`, `org.nav`) are in the catalogue so manifests can declare them now, but they are not served: serving them needs an org page that aggregates the org's repository installations, which is a later change and must not reintroduce org installations.

## Goals / Non-Goals

**Goals:**
- A new extension contributes UI with no web change: what the web shows is data from the forge.
- The host can check and authorize everything it renders or runs: declared slots, declared actions, rights per contribution and action, documents within limits.
- One source of truth for the UI vocabulary, shared by the host, the SDK and (later) the web.

**Non-Goals:**
- Making the web render from contributions; that is the next change, and the only consumer of the new endpoint until then.
- Org pages, or an org contributions endpoint.
- A full JSON Schema validator in the forge (see D6).
- Evaluating `when` expressions: visibility is the slot and the right; anything finer is the extension's own render.

## Decisions

### D1. The catalogue is the host's, in one place

`crates/tartan-extensions/src/contributions.rs` holds `SLOTS` (catalogue `tartan-slots@1`): each entry fixes the slot's name, its optional parameter (`entity.panel:<kind>`, `file.renderer:<glob>`), its scope (repo, or org: reserved), its kind (opens a page, renders in place, or command), the context fields its renders get and the least right it may declare (`settings.repo` needs `admin`). A slot is added in a minor version of the world; changing or removing one needs a new catalogue version. Manifests are not validated in CUE (they are JSON the build copies), so the CUE types are unchanged.

| Slot | Kind | Context |
| --- | --- | --- |
| `repo.tab`, `repo.page` | page | route parameters |
| `repo.overview.widget`, `repo.sidebar`, `settings.repo` | render | — |
| `entity.panel:<kind>` | render | entity of that kind |
| `file.renderer:<glob>`, `file.decorator` | render | ref, path (matching the glob) |
| `change.panel` | render | ref, entity `{kind: change}` |
| `command` | command | — |
| `org.dashboard.widget` (render), `org.nav` (page) | reserved | — |

### D2. Contributions are pages, slot entries, actions and commands

```json
"contributes": {
  "pages":   [{"id": "board", "route": ":board?", "title": "Boards", "render": "board"}],
  "slots":   [{"slot": "repo.tab", "id": "boards", "page": "board", "icon": "project", "badge": "open", "right": "read"},
              {"slot": "entity.panel:issue", "id": "issue-board", "render": "issue_panel"}],
  "actions": [{"id": "move", "right": "write", "input": {"$ref": "#/tools/move/input"},
               "invalidates": ["board", "issue-board"], "events": ["x.issues.*.issue.updated"]}],
  "commands":[{"id": "move-card", "title": "Move a card", "action": "move"}]
}
```

Checked in `Manifest::parse`, so at registration (module sync) and again whenever the forge loads a package:

- every slot is in the catalogue, with a valid parameter (entity kinds `[a-z][a-z0-9_-]{0,31}`; globs relative, without `..`, of safe characters, compiling with the `glob` crate);
- page, slot and command ids share one namespace (`[a-z0-9][a-z0-9_-]{0,63}`) and are unique; action ids (`[a-z0-9._-]{1,64}`, as the UI's action references) are unique;
- a page slot names a page in `pages` and no renderer; a render slot names no page; commands are only in `commands`; every page is opened by some slot (an unreachable page is a mistake);
- routes are at most 8 segments of `[a-z0-9][a-z0-9_-]*`, `:param` or a final `:param?`, parameters once each, and no two pages answer the same paths;
- rights are `read`, `write` or `admin`, at least the slot's least right; actions are `write` or `admin` (an action changes data; reading is `render`); a command's right is at least its action's;
- `invalidates` names pages or slot entries; `events` are dotted patterns; `input` is a schema object or `{"$ref": "#/tools/<tool>/input"}`, resolved against `contributes.tools` when parsed;
- unknown fields are refused, so `when`, `label`, `route` and `role` on slot entries fail loudly. `role` is removed from the first-party tools: their `access` already says read or write, and no code read the numbers.

The renderer (`render`) defaults to the entry's id; it lets one renderer serve several contributions (the extension tells them apart by `ctx.contribution`).

### D3. Rights are enforced in the extension actor

The gateway passes the principal's rights (`read`, `write`, `admin`) with every `Render`, `Act` and `Badges`; the extension actor, which has the manifest, resolves the contribution or action and answers `denied` (403) when the right is missing, `not_found` (404) for an undeclared contribution or action, and `invalid` (400) for a payload that fails its input check. The route classes stay as they were (`render` is read, `actions` write), so a reader is still refused actions at the gateway before the actor is reached; `admin` actions and contributions are refused by the actor.

### D4. WIT `tartan:ext@0.2.0`

```wit
record slot-context {
  slot: option<string>,          // catalogue slot, e.g. "entity.panel:issue"; none outside views
  contribution: option<string>,  // the page or slot entry id
  node: string, repo: option<string>,
  git-ref: option<string>, path: option<string>, entity: option<entity-ref>,
  viewer: option<actor>,
  rights: list<string>,
  route: list<tuple<string, string>>,
  mode: install-mode, extra: option<json>,
}
export render: func(renderer: string, ctx: slot-context, props: json) -> result<json, error>;
export badges: func(ctx: slot-context) -> result<json, error>;
export on-action: func(action: string, payload: json, ctx: slot-context) -> result<json, error>;
```

The version is the WIT package version and the manifest's `api`; the host refuses any other `api`. There is no compatibility shim: all three extensions and the SDK move together and nothing is released.

The host fills `git-ref`, `path` and `entity` only where the slot's catalogue entry provides them, from the body the web sends (`{route, ref, path, entity}`), and drops the rest: an entity panel gets an entity of its kind or the call is `invalid`; a file renderer gets a path matching its glob or the call is `not_found`; a page's route is matched against its pattern or the call is `not_found`.

`render` and `badges` run as read calls (`CallKind::ReadTool`): read-only SQL and no effects, but they may call other installations' read tools, read-only. Kanban needs this, since its board render asks Issues for its properties; the old spec refused all calls during `render`, which broke property-bound boards.

`badges(ctx)` returns `{<badge key>: number | short string | null}` for the keys slots declare; the host keeps only declared keys and calls it only for installations that declare a badge.

### D5. `tartan-ui@2`, one schema

`sdk/tartan-ui.schema.json` (JSON Schema 2020-12) defines documents (`{v: 2, root, refreshOn?}`), every node and action results (`$defs/actionResult`). The SDK's tests validate the output of every builder against it (with the `jsonschema` crate, a dev-dependency of the MIT SDK only) and check that every node the schema defines has a builder. The forge checks documents itself (`crates/tartan-forge/src/ui_check.rs`), and a test asserts its node list and tones are the schema's:

- at most 500 nodes, 64 KiB serialized, 16 levels of nodes;
- only the schema's node types; `html`, `innerHTML` and `dangerouslySetInnerHTML` keys refused anywhere: there is no HTML;
- `href` is an http(s) URL, a forge path (`/…`, not `//…`) or a relative path, without whitespace or backslashes — so no `javascript:`, `data:` or other scheme; `rowHref` is a relative template; an action result's `navigate` is a forge path or a relative path;
- tones are `neutral | info | success | warning | danger | muted`;
- `action`, `onMove`, `onChange` and `onSave` intents name declared actions; a `query` names one of the extension's own tools declared `access: "read"`;
- `invalidate` in an action result names the extension's pages or slot entries;
- `person` nodes as before (atproto-identity D14).

Rich nodes and what the web does with them:

| Node | Web behaviour |
| --- | --- |
| `board` | columns × lanes; dropping a card posts `onMove` with `{…onMove.payload, …card.payload, column}` (and `lane` when `moveLanes`) |
| `propertyEditor` | typed properties (Issues' kinds); a change posts `onChange` with `{…payload, properties: {name: value}}` |
| `markdownEditor` | rendered Markdown with an editor; saving posts `onSave` with `{…payload, <name>: text}` |
| `diff` | the web renders the diff of `ref` (and `path`) from Git, with annotations |
| `query` | the web calls the read `tool` with `args`, shows `items` as `columns`, pages with `paginate {param, next}` |
| `form` | as in @1, with `select` (optionally `multiple`) and `checkbox` fields |
| `timeline` | entries with time, actor and text |
| `filterBar` | a change renders the same contribution again with `props` merged |

Relative links resolve against the extension's base page in the web (the page with route `""`), which keeps extensions free of the web's URL scheme and of the gateway's path layout.

### D5a. Additions for parity with the bespoke views

Rendering Issues and Kanban generically lost what their bespoke views showed. These additions to `tartan-ui@2` bring it back without anything extension-specific in the web; all are optional fields or one new node, so documents written before stay valid.

| Where | Addition | Web behaviour |
| --- | --- | --- |
| `$defs/icon` | `[a-z0-9-]{1,32}`, as manifests name icons | the web's icon set, a generic icon for a name it does not draw |
| `$defs/propertyDef` | the `propertyEditor` definition, shared, with `colors` and `default` | — |
| `query` | `layout: "list"` | two-line rows: lead, title and id, aside; meta below |
| `query` columns | kinds `id`, `icon`, `chips`; `place` (`lead`, `title`, `aside`, `meta`), `prefix`, `tones` and `icons` (by value), `defs` (the result field holding property definitions), `limit` | an id as `#n`; a state icon in its tone; property chips typed and coloured (label hues hashed from the option, or the property's `colors`); a person cell may be an actor `{id, kind?, onBehalfOf?}` |
| `filterBar` | filter `placeholder`, `variant` (`segmented`, `dropdown`), option `count`; `refresh`; `end` nodes | counts in the segmented control; a drop-down's placeholder is its empty choice; text filters apply as typed (after 250 ms); a refresh button; e.g. a "New issue" link button at the end |
| `board` | `defs`, `chipLimit`; card `ref`, `entity {kind, id}`, `properties`, badge `icon` | `#n` and state badges head the card; properties as chips; without `href` a card links to the page showing its entity |
| `nav` (new node) | `{label?, items: [{text, href, icon?, note?, current?}]}` | pills linking between views (a board switcher), the current one marked |
| `heading` | `subtitle` | muted text beside the heading |
| `link` | `icon`, `variant` (`text`, `button`, `primary`) | a link shown as a button, or a quiet link with an icon |
| `row` | `align: "baseline"` | — |
| action result | `navigate` may be relative to the extension's base page | Issues' `create` goes to the new issue |

An entity link resolves by the convention `pageEntity` already uses: the page, of whichever extension, whose id is the entity kind and whose route is one parameter. Kanban names `{kind: "issue", id}` and never Issues' URL. The host checks the new keys like the old: `nav` links are links, `tones` values are tones, and `icon` and `icons` values are icon names. A document that declares `refreshOn` shows a quiet "Live" state (last updated, pause, refresh) while the web polls it.

Issues' `list` tool takes `q` (titles containing it, or the issue numbered `12`/`#12`), and Issues has a `new` page (route `new`, slot `repo.page`, right `write`) holding the form, which the list's filter bar links to. Kanban renders the first board when none is chosen, with a `nav` between the boards, the layout as the heading's subtitle, Issues' property definitions on the `board` node and `refreshOn` Issues' snapshots.

### D6. Action payloads: a structural check, not a validator

No JSON Schema validator is a dependency of the forge, so the host checks payloads against the subset of keywords Tartan's manifests use: `type`, `enum`, `const`, `required`, `properties`, `additionalProperties: false` (or a schema), `items`, `minLength`, `maxLength`, `minimum`, `maximum`. Other keywords are not checked; extensions keep checking their own input, as Issues does. Adopting a full validator (`jsonschema`, as the SDK's tests already use) for tool arguments and action payloads is a follow-up task.

### D7. The contributions endpoint

`GET /-/api/orgs/{org}/repos/{repo}/contributions` (route class read) lists the repository's enabled installations, reads each package's manifest from the forge actor, and merges, in installation order:

```json
{
  "catalogue": "tartan-slots@1",
  "rights": ["read", "write"],
  "contributions": [{"extension", "extensionName", "id", "slot", "kind": "page" | "render",
                     "title", "icon", "right", "render", "page": {"id", "route", "title"} | null,
                     "badge"?: value}],
  "actions":  [{"extension", "id", "right", "invalidates", "events", "input"}],
  "commands": [{"extension", "id", "title", "action", "icon", "right"}]
}
```

Entries whose right the caller lacks are left out, and org-scope slots are not served. `render` is what to post to `…/extensions/{extension}/render/{render}`: the page id for page slots, the entry id otherwise. The route sits beside the existing extension routes in `extension_routes.rs` and uses `resolve_repo` like them, so the open rework of gateway paths into nested groups rebases over one more `/orgs/{org}/repos/{repo}/…` route.

`render` bodies are `{props?, route?, ref?, path?, entity?}` and `actions` bodies `{payload?, contribution?, route?, ref?, path?, entity?}`; unknown keys are refused, so a caller still posting bare props gets 400 rather than a silently empty render. `tools` bodies are unchanged.

### Deviations from the approved plan

- **`slot` and `contribution` are `option<string>`**, not `string`: the same record is the context of gates, tools, events and timers, which have neither.
- **`render`'s first parameter is the renderer**, not the contribution id: the manifest's `render` field names it (defaulting to the id), and `ctx.contribution` carries the id. One renderer can then serve several contributions, and the extension's dispatch stays stable when ids change.
- **The example command `new-issue → create` is not in Issues**: a command runs its action with an empty payload, and `create` needs a title. Commands that need input wait for a command form; the fixture's `ping` command shows the mechanism.
- **Package versions are not bumped**: the web's onboarding text names them, and this change may not touch the web; nothing has been released.
- **No org endpoint**: org slots are reserved (see Context).
- **Kanban's board page has no `entity.panel:issue`**: it would need the board a card is on from the issue page; left for when the web renders panels.

## Risks / Trade-offs

- [The structural payload check misses keywords] → Extensions still check their input; a full validator is a listed follow-up.
- [Rendering may now call read tools, so a render can be slower] → Calls are read-only and bounded by the same fuel and time limits; only read tools are reachable.
- [Badges cost one call per installation that declares them on every contributions request] → Only installations declaring a badge are called, read-only; a failure yields `null` rather than failing the listing. Caching is possible later.
- [Breaking manifests and WIT] → Nothing is released; the three in-tree extensions and the SDK move together.
