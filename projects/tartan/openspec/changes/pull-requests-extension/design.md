## Context

An extension runs in WebAssembly with a 10 second limit and no network. Rebasing needs Git objects, a push and the forge's credential.

## Decisions

### D1: The forge moves branches, the extension decides

The import is one operation, not a Git library. The extension never holds a credential or an object. Alternative: give extensions raw object reads and writes, and let them build commits. That puts merge logic in every extension and makes an unsafe push possible.

### D2: Updates are queued effects

`update` joins the call's other effects. It is written to a table of the installation's actor in the call's transaction, so a failed call asks for nothing. The outcome is delivered to `on-event` and the row deleted in one transaction, so the extension sees it exactly once. A failed attempt is retried with a growing delay up to 5 times, then answered as a refusal. Disabling the installation drops what is queued.

### D3: Nothing moves unless both branches are where the extension saw them

The push is atomic and carries a lease for the target, and for the source when it is deleted. New commits are deterministic (their time is the time of the request), so a retry after a lost answer finds its own commit already there instead of landing twice.

### D4: Replayed commits keep their author and change id, not their signature

A signature covers the commit's parents, so a replayed commit cannot keep it and the forge holds no signing key. Repositories that require signatures use fast-forward. Commits with Jujutsu conflicts are refused.

### D5: Who may ask

Only a write tool or an action, by somebody who holds `write` on the repository, from an installation on the repository. The push is recorded as made by that person. Events and timers may read but not update, because nobody is asking.

### D6: `merge-tree`, not a work tree

The forge runs `git merge-tree --write-tree` in a bare copy, so there is no checkout and no hook runs.

### D7: Gates fail closed, except for administrators

A gate that fails, times out or is missing refuses the push, because a rule that disappears when it breaks is no rule. The configuration that installs the extension is on the branch it protects, so a broken gate would lock everybody out: people who hold `admin` may push when a gate cannot answer. A veto still binds them unless the extension decides otherwise. An MCP credential never carries `admin`.

The gateway reads only the ref commands, at the start of the request, and forwards the rest as it arrives. It answers a refused push itself with Git's report format. A request whose commands it cannot read, such as one with a push certificate, is refused.

### D8: Core's drafts move through the repository's log

Core announces every draft with its whole content in `pull.drafted`: those from before the event carried it when the repository actor next starts, new ones as they open. An installation receives what the log recorded before it, so the extension takes the drafts over with their numbers whenever it is installed, and core needs no import interface. The draft was a snapshot, so the extension then looks at the branch: landed, deleted or moved since.

The numbers are free only while nobody opens a pull request in the moment between the installation and the last imported draft. An import whose number or branches are taken is skipped.

The two repositories with drafts installed the extension before core's code was deleted. `open_draft_pull_request` stays in core, because agents know it, and opens the draft in the extension.

### D9: Required checks are the extension's, from the ledger's own log

The CI ledger already appends every run to its log, so the extension subscribes to `ci.run.updated` and keeps the newest run of each branch and pipeline. Core gains no notion of a required check. The ledger changed in what a run is compared with. It compares a branch with `main` instead of with its previous push, which would let a later, unrelated push report "nothing to do" over a failure. Comparing with `main`'s tip needs no history; for a branch that is behind, it can only run more. Runs of `main` are compared with its last commit that passed, for the same reason. The ledger also cancels the runs of a deleted branch and of an older push to a branch, which would hold up the others.

A queue that lands a pull request once its checks pass is left out: events may not move branches (D5).

### D10: Branches of other repositories are copied to `refs/pulls/`

A pull request from a fork needs its commits here, to show, build and land them. The forge copies them to `refs/pulls/<number>/head`, outside `refs/heads/`, so that nothing that follows branches (CI, mirrors, clones, other extensions) sees them. Alternative: a branch such as `forks/ada/fix`. Everything would then treat a stranger's code as the repository's own.

Fetching is the forge's, because an extension has no network. It has its own queue: the other server may be slow on purpose, and landing must not wait for it. Git runs with the resolved public addresses pinned, so a name cannot resolve to another address between the check and the connection.

### D11: Approval is a ref

An approval copies one commit to `refs/pulls/<number>/checks`. The CI ledger follows that ref and no other under `refs/pulls/`, so a fetch cannot start a run even if the extension is wrong, and the ledger needs no notion of a pull request. It names the commit, so what was not looked at is not approved. There is no standing approval for an author.

The extension's gate refuses pushes to `refs/pulls/`, administrators included.
