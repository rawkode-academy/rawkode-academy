## Closing syntax

| Question | Decision | Why |
| --- | --- | --- |
| Must the line stand on its own at the end of the message, as `Closes: WEB-1` or `Closes: tartan#12`? | Yes | “Fixes #12” can appear in examples, quotes and commits imported from GitHub. The original review found 11 such lines in 3,000 commits on main. |

## Decisions

### D1 The line

Read the raw landed commit. In the last paragraph, match a whole,
unindented line with `Closes:`, one space and one target. Ignore trailing
blank lines. A quoted example, Markdown link, list or sentence cannot
supply a target. Each issue has its own line.

| Target | How the repository identifies it |
| --- | --- |
| `#12` | Its own Issues installation |
| `tartan#12` | The stable cuenv project name `tartan` |
| `TAR-12` | The project that owns prefix `TAR` in this repository |
| `acme/mono#TAR-12` | The same prefix lookup only if this repository's full path is `acme/mono` |

Match the keyword, project name and prefix ignoring ASCII case. A path
uses the forge's canonical lowercase spelling. Prefix forms take the same
unpadded number as Issues. Preserve the existing numeric forms. Without
prefix support, ignore prefix forms.

A pull request into `acme/store` might have this description.

```text
Compare the fix with other/wiki#WEB-1.

Closes: WEB-1
```

The description can show two links. If that text lands in a squash commit,
only Store's issue closes. Rendering, editing and commenting do nothing to
issue state. The closing parser never reads generated HTML.

### D2 Whose commits count

Use the person who pushed or landed the change on the default branch.
Commit authorship alone grants no permission. Creating the branch,
importing a repository and pushes by a build or an unknown or untrusted
pusher close nothing.

Check that the person can close this issue by hand in the target project
at the time of the close. Permission to land pull requests alone is insufficient.

### D3 One reader

Only the repository's own Issues reads the push's commits. Compare a
qualified path with the receiving repository's full path before looking up
a prefix. Reject a mismatch as a whole, even when the person can manage both
repositories. Never ask another repository about its projects or try a
rejected reference again as a bare key.

Ask the repository actor for the stable project that owns the current or
retired prefix, using the [project prefix reservations](../project-issue-prefixes/design.md).
Check that name against the closing configuration. A project's prefix
doesn't opt it in. Ignore unknown prefixes and inactive installations.
Persist the resolved targets before dispatch. The destination checks the
current opt-in and the person's permission again before closing.

Configure this on the repository installation alone. Omitted destinations
are off, including the repository itself. A project’s own configuration
cannot grant itself permission to close from commits.

```cue
package tartan

extensions: "issues.tartan.rawkode.academy": settings: closeFromCommits: {
    repository: true
    projects: ["site", "tartan"]
}
```

The reader declares `repositoryOnly: true` on its `ref.updated` subscription.
The host accepts `commit.targets` only from this reader on a trusted local
push. It consumes the effect before publishing events and saves batches of
resolved installation IDs and numbers in the existing inbox row. The next
delivery dispatches one batch. A destination receives the authenticated
person in a private event. No public tool accepts a simulated push.

### D4 Limits

Skip pushes with more than 500 new commits and say so on the Issues page.
Store the lines first, then handle 50 at a time because one call may record
at most 256 changes. Resume after an interruption. Show final failures on
the same page.

### D5 Once

Deduplicate by repository ID, commit ID, destination installation and
integer issue number. For a project named `site` that renamed `WEB` to
`SITE`, the lines for `WEB-1`, `SITE-1` and `site#1` identify one target.
The repository's `#1` remains a separate target.

Keep that identity on retry, even if the prefix changes. Record a
successful close with its deduplication record in one transaction.
Redelivering the push or landing the same commit after a reopen leaves the
issue open. A rebase creates a new commit that can close the issue again.
