## 1. The forge

- [x] 1.1 Limit the push subscription to the repository's own Issues installation.
- [x] 1.2 Check a person's permission to close the specific repository or project issue.
- [x] 1.3 Expose the repository's prefix reservations to its own Issues reader. Resolve the current owner and aliases to a stable project. Reject foreign paths before lookup.

## 2. Issues

- [x] 2.1 Apply the closing configuration and parse final lines in raw landed commits. Cover `#1`, `site#1`, `WEB-1` and `acme/store#WEB-1`.
- [x] 2.2 Store and deduplicate targets by commit and numeric identity. Check opt-in and permissions on dispatch, close once and report failures on the Issues page.
- [ ] 2.3 Test duplicate prefixes in two repositories, nested paths, retired prefixes, a prefix change during retry, mixed spellings and an unknown key. Verify a foreign target cannot trigger a remote read or a local close.
- [ ] 2.4 Test quoted examples, linked mentions, squash descriptions, unlisted projects, missing permissions, reopen and rebase. Cover 500 long commits, 501 commits, 257 lines and an interrupted call.

## 3. Rollout

- [x] 3.1 Update the Nimbus Issues and Extensions guides in `docs/` with closing syntax, link-only mentions and examples in two repositories.
- [ ] 3.2 Release with one restart and turn it on for project `tartan`. Verify both numeric forms without a prefix and local keys with a prefix.
- [ ] 3.3 Run `scripts/e2e.sh`.
