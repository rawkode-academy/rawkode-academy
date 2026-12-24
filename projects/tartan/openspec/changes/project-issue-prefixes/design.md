## Behaviour for existing issues

| Question | Decision | Why |
| --- | --- | --- |
| 1. Which issues get the new prefix? | All issues in the project, including closed and imported ones. | One rule covers the entire list. If the highest number is 400, the next issue is `TAR-401`. |
| 2. Can another project take a retired prefix? | No. Keep it as a search alias for the original project for the life of this repository. | A reference in an old review must never lead to another team's issue. Even a prefix used by mistake stays reserved. |

## Decisions

### D1 Configure Issues in the project's CUE package

The root can install Issues for every project. Keep the prefix out of the
shared defaults. Here the root module depends on a version of
`tartan.rawkode.academy/issues` that supports the setting.

```cue
// tartan.cue at the repository root
package tartan

import "tartan.rawkode.academy/issues"

extensions: "issues.tartan.rawkode.academy": issues.#Extension
projects: extensions: "issues.tartan.rawkode.academy": issues.#Extension
```

```cue
// services/api/tartan.cue
package tartan

extensions: "issues.tartan.rawkode.academy": settings: prefix: "API"
```

```cue
// apps/web/tartan.cue
package tartan

extensions: "issues.tartan.rawkode.academy": settings: prefix: "WEB"
```

Tartan evaluates each project separately and unifies its package with the
root's `projects`. Properties and version pins still come from those defaults.
A project that installs Issues itself can set `settings.prefix` in its own
`issues.#Extension` entry. The repository's own `extensions` entry has no prefix.

Choose one to ten uppercase ASCII letters or digits, beginning with a letter.
Tartan inserts the hyphen. Add this optional constraint to `#Settings` in
`extensions/issues/cue/issues.cue`.

```cue
package issues

#Settings: {
	prefix?: string & =~"^[A-Z][A-Z0-9]{0,9}$"
}
```

The Academy declares Issues inline, so its CUE package does not import this
schema. Before applying a prefix, the forge checks the exported value and
requires a supporting Issues package. The 0.13.0 schema rejects
`prefix`, and its runtime would ignore a value supplied inline.

### D2 Keep one sequence per installation

The durable identity is the Issues installation and its positive integer
`number`. The project is the cuenv name attached to that installation.
An issue's optional `project` field is a path used for filtering. It never
chooses a counter or a prefix.

Keep the serialized write in `extensions/issues/src/store.rs`. Start at 1.
Each new issue takes one more than the largest number, including closed
issues and imports. That applies to incoming moves and the first failure
of a scheduled pipeline too. GitHub imports keep their numbers and can
leave gaps.

Derive `key` on read from the applied prefix and the decimal number. A
prefix edit changes configuration alone. It leaves issue rows and their
`version` intact, with no synthetic update events or board rebuilds.

### D3 Check ownership where all projects are visible

Only the repository actor can compare installations. Keep a unique mapping
from each accepted prefix to the stable cuenv project name in the repository's
SQLite database. The active spelling comes from the applied Issues settings.
Earlier spellings still belong to that project. A directory move or a display
name change leaves the mapping intact.

During reconciliation, gather valid claims before applying the projects.
Check existing owners first, then group the remaining claims by prefix.
Refuse every contender for an unowned duplicate. Traversal order must never
pick a winner. A transient evaluation failure defers new claims that could
still conflict until the pass is complete. Existing owners and independently
valid settings remain usable.

Store a new reservation, its installation plan and configuration events in
the same transaction. A refusal, stale attempt or rollback of that transaction
reserves nothing. Reapplying the same commit is idempotent. Disabling a project
keeps its reservations with its data. Restoring the same cuenv name restores
access under the usual rules.

### D4 Use the key for reading and the number for writes

These calls all target the `api` project's Issues installation.

| Call | Result |
| --- | --- |
| `get({"number":12})` | Issue with `"number":12` and `"key":"API-12"` |
| `get({"key":"API-12"})` | Same issue and comments as the numeric call |
| `list({"q":"api-12","state":"all"})` | Number 12 and any literal title matches, newest first |
| `get({"key":"WEB-12"})` | `not_found`, even if `api` has a number 12 |

Give project views the current prefix as optional `extra.project.issuePrefix`
in the call context. Refresh their plan revisions when it changes. Give only
Issues the project's reserved prefixes for lookup. An alias names the entire
sequence, including numbers created since the rename. Removing the setting
restores `#12` on screen while earlier keys still find that project's 12.

Use one formatter in the extension SDK. In the issue list, use the `key` field
with an empty column prefix so the renderer adds no extra `#`. Keep
`rowHref` as `{number}`. Kanban, Delivery and Reviews format the numbers they
already hold when they render. Old snapshots work unchanged. Keep
`issue.created`, `issue.updated` and comment events numeric so an event replay
can never restore an obsolete spelling.

### D5 Move by number and label the destination

Moving `API-12` to Web when its highest number is 8 creates `WEB-9`.
The original still answers at its own URL, closed with a link to the target.
The move handler formats the number returned by the destination's `import`
using its applied prefix. It uses that key in the link text and returns
`to.key` for the confirmation. It keeps the numeric path, `to.number` and
`movedFrom` marker `api#12`. A retry after a prefix edit finds the same row.
Existing comments remain as written. Moves of other extensions are unchanged.

Keep links such as `/acme/mono/-/p/api/x/issues.tartan.rawkode.academy/12`
and mutation payloads such as `{"number":12,"state":"closed"}`.

### D6 Resolve references in the repository that owns the prefix

Suppose `acme/store` and `other/wiki` both have a `WEB-1`. In a pull request
opened against `acme/store`, these references have distinct destinations.

| Written in prose | Where the reader lands |
| --- | --- |
| `WEB-1` or `acme/store#WEB-1` | Issue 1 in Store's project that owns `WEB` |
| `other/wiki#WEB-1` | Issue 1 in Wiki's project that owns `WEB` |
| `acme/team/store#WEB-1` | Issue 1 under the full nested repository path, if readable |

Use the repository that owns the text as the default. For a pull request
that is the base repository, even when the head comes from a fork. Resolve
an explicit path from the forge root using Tartan's `NodePath` rules. A
single slug names a top-level repository. Resolve the current path just as a
repository URL does. Changing `WEB` to `SITE` preserves `WEB-1` as an alias.
Moving the repository still requires updating the path in qualified references.

Have the web app group distinct keys by destination and issue bounded reads
such as `GET /-/api/tree/other/wiki/-/issue-references?keys=WEB-1,API-2`.
The gateway applies normal repository access and token limits, then asks
that repository for each prefix owner. Check the active Issues installation
and issue as the viewer through a read-only call. Return only the matched
keys and their numeric paths, for example
`{"WEB-1":"/other/wiki/-/p/docs/x/issues.tartan.rawkode.academy/1"}`.
Avoid sending the source document or exposing the ownership table. An
unreadable repository keeps its usual access response. A missing match or
failed read leaves the reference as text. Never retry the suffix locally.

The Issues tools still address one installation. A caller that wants to
edit an issue selects the destination repository and project explicitly,
then uses its numeric issue number. No global index or cross-repository
extension calls are needed for these links.

### D7 Link the words that the author wrote

In `web/src/lib/issue-references.ts`, use the sanitised document and visit ordinary
text nodes in repository context. Match whole qualified references before
bare keys. Keep malformed paths, URL fragments and longer identifiers
intact. Skip links, code and preformatted blocks. Use uppercase prefix
spelling in prose to avoid turning names such as `web-1` into links. Direct
lookup and search still accept lowercase input.

Leave the text in place while lookups run. For each readable match, create
an anchor with the original text and the same-origin issue path, using the
existing safe link handling. Keep results within the current reader and
render. Discard late results after an edit, navigation or sign-out. Never
put reader-specific links into stored Markdown or a shared page cache.

Rendering a mention has no side effects. The
[commit-closing change](../close-issues-from-commits/proposal.md)
interprets explicit `Closes:` lines in landed commits.

## Rollout

1. Deploy the ownership check and optional context field. Publish compatible
   extension versions, including the Issues schema and Kanban's dependency.
2. Upgrade the pins with prefixes omitted. Verify ordinary `#12` links and
   numeric clients, then opt in one project at a time through CUE.
3. Deploy the lookup before enabling automatic links in the web app. Check
   the same public comment as a reader with and without destination access.
   Disabling the renderer leaves the original text and explicit links intact.
4. To roll back the display, remove the setting while the supporting versions
   remain installed. Numbers, links and ownership survive. Older extensions
   can still use the numbers but do not understand keys.
