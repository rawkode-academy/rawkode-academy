## Why

Tartan and the website can both have an issue `#12`. In a review, `TAR-12`
and `WEB-12` tell the reader which team to ask.

Keep each project's existing sequence. Once the root installs a version of
Issues that supports prefixes, a project can opt in with one line in its
`package tartan`.

```cue
// projects/tartan/tartan.cue
package tartan

extensions: "issues.tartan.rawkode.academy": settings: prefix: "TAR"
```

| Where the issue was opened | Number stored | What people see | Next issue |
| --- | --- | --- | --- |
| Tartan | 12 | `TAR-12` | `TAR-13` |
| Website, with prefix `WEB` | 12 | `WEB-12` | `WEB-13` |
| Repository | 12 | `#12` | `#13` |

Each row assumes 12 is the highest number in that installation. Opening an
issue in one row leaves the other two counters alone.

Two repositories can both have a `WEB-1`. In a pull request in
`rawkode-academy/monorepo`, a reviewer can write
“Compare WEB-1 with another-org/platform#WEB-1” and follow each link.

## What Changes

- Write `WEB-1` for this repository or `another-org/platform#WEB-1` for
  another repository on the same forge. Include the full path for nested
  groups, as in `acme/team/store#WEB-1`.
- Tartan links these references in Markdown, including issue descriptions,
  comments and pull requests. Each reader sees links only to issues they
  can read. Missing or inaccessible targets remain plain text.
- Paste a key into the project's search box or pass it to its `get` tool.
- A project can start using a prefix at any time. Existing issues keep their
  numbers, links, comments and history. Without a prefix, issue 12 stays `#12`.
- Within one repository, a prefix names one project. Keep
  old keys working even after a prefix changes.

The [design](design.md) applies the current prefix to every issue and reserves old prefixes for the same project.

## Capabilities

### New Capabilities

- [`issue-references`](specs/issue-references/spec.md) resolves local and
  repository-qualified references for the reader and links them in prose.

### Modified Capabilities

- [`config-reconciliation`](specs/config-reconciliation/spec.md) checks the
  project setting and prevents two projects from claiming the same prefix.
- [`issues-extension`](specs/issues-extension/spec.md) defines keys, lookup,
  display, imports and moves while preserving numeric issue identity.

## Impact

The forge records prefix ownership per repository and provides a read-only
lookup for the web app. Issues gains a CUE setting and a read-only `key` in
tool results. Kanban, Delivery and Reviews use that key for issue links.
Stored Markdown, numeric routes, write arguments, event identities, issue
rows and pull request numbers stay intact. The
[commit-closing change](../close-issues-from-commits/proposal.md)
defines which explicit instructions can close an issue.
