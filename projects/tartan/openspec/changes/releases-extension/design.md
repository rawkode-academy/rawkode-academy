## Context

An installation is on a repository or on one cuenv project in it. It has its own database, no network and 10 seconds for a call.

## Decisions

### D1: The tag is what counts

A release is published when its tag exists. The extension asks for the tag and waits for the answer, and it treats a tag somebody pushes in the same way. So `git push` keeps working, a clone holds every version, and nothing in the extension can disagree with Git for long. Alternative: a record in the extension that creates a tag as a side effect. That leaves two truths when a tag is moved or deleted.

### D2: Tags use the queue that moves branches

`create-tag` is a queued effect like `update`, in the same table with the same retries, gates and single answer. The write names the tag as absent, so a tag that exists is never moved. A retry that finds its own tag there answers as a success.

### D3: A project may create a tag, but not move a branch

A branch belongs to the whole repository. A tag for a project names the project, takes nothing from anybody and cannot replace a tag that exists.

### D4: The person is the publisher

Only a write tool or an action may ask, for a person who holds `write`. The tag names Tartan with that person's account as its tagger. It is not signed: Tartan holds no signing keys. Where signed tags are wanted, people push their own, and the extension follows.

### D5: Notes are written once and then belong to people

Notes come from the commits since the version before. Notes a person has edited are never written over unless they ask. The first release's notes do not list the whole history.

### D6: Files stay where they are

A release lists a name, an address and a digest. Tartan would otherwise need storage, quotas and scanning for them, and it already has an image registry.

### D7: Withdrawn, not deleted

People may depend on a published version, so it can be marked as not to be used, with a reason, and it stops being the latest. The tag stays.

### D8: Listing commits is bounded

`commits` returns at most 500 and reads at most 5,000. The pages ask for commits only when the reader may write, so a crawler cannot make the forge walk history.
