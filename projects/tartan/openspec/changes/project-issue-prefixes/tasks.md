## 1. Configure a project

- [x] 1.1 Extend Issues' CUE `#Settings` with optional `prefix`. Check typed and inline settings against the same valid, invalid and omitted values. Cover inherited properties, concrete CUE conflicts, scope and package support.
- [x] 1.2 Add repository prefix reservations keyed by prefix and owned by stable project name. Validate all claims before applying them. Commit reservations with the installation plan and events.
- [x] 1.3 Test duplicate claims in either order, an existing owner, a failed transaction and retry, two repositories, project moves, removal and restoration.
- [x] 1.4 Supply the active prefix to project views and accepted aliases to Issues. Refresh affected plan revisions after a prefix change without rewriting issue data.

## 2. Display and resolve issue keys

- [x] 2.1 Add the shared formatter, exact key parser and read-only `key` to Issues' results. Update the manifest schemas and protocol. Keep snapshots, transfer objects, writes, cursors and routes numeric.
- [x] 2.2 Support `get` by key and `list.q` by key. Test old spellings, malformed and foreign keys, title matches, filters, permissions and existing numeric HTTP and MCP calls.
- [x] 2.3 Update Issues' list, detail and confirmations, Kanban cards, Delivery and Reviews. Check numeric links and old snapshots in the web app and sandbox. Check that pull request numbers stay unchanged.
- [x] 2.4 Use the destination key in move comments and confirmations. Verify target numbering, transfer retries across a prefix edit, imports with gaps, concurrent creates, the numeric limit and scheduled failures.

## 3. Link issue references

- [x] 3.1 Resolve bare keys in the repository that owns the text and qualified keys at their full forge path. Add the read-only lookup with destination permissions, token restrictions and numeric URLs.
- [x] 3.2 Link whole references in rendered Markdown, including READMEs, issue and pull request descriptions, comments and reviews. Batch repeated keys and discard stale results. Keep code, links and stored source intact.
- [x] 3.3 Test two repositories with `WEB-1`, nested paths, forks, aliases, closed issues, malformed references and failed reads. Check private targets as different readers and after sign-out. Verify no write or closing event occurs.

## 4. Release and verify

- [ ] 4.1 Publish compatible extension versions and update the relevant CUE pins, packaged examples and test fixtures. Exercise an upgrade with prefixes omitted, then enabling, changing and removing one.
- [x] 4.2 Update the Nimbus Issues, Projects and Pull requests guides in `docs/` with CUE examples, lookup, conflicts, alias lifetime, local and qualified links, permissions and rollback.
- [x] 4.3 Run `scripts/e2e.sh`.
