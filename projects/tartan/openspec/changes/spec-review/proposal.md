## Why

New features start as an OpenSpec change in a pull request, and approving the change is what lets building start. Today that pull request shows raw Markdown and a file diff. Nobody can answer an open decision, comment on a requirement or approve there, and anyone who may land pull requests can land a spec.

This is a specification only. Approving it also approves the suggested answers to the four [open decisions](design.md), unless the review says otherwise.

## What Changes

- **A pull request opens on its specification.** One that adds or edits an OpenSpec change shows why, what changes, open decisions, requirements, design and tasks in reading order. Requirements are marked added, changed, removed or renamed against the base branch, and a changed one marks the words that differ. The files stay one tap away.
- **Open decisions can be answered.** Each shows the suggested answer and the reason. The reviewer takes it or writes another.
- **Comments belong to a requirement.** They stay with it when the text around it moves.
- **One review, sent once.** Answers and comments are sent together, with an approval or a request for changes. After a new version, the page opens on what changed since the last review.
- **Approval becomes a rule.** A repository names paths that need approval. Landing them on the default branch is refused until a person with the permission `reviews.approve` has approved that exact commit in their browser. Agents and command-line sign-ins can't approve.
- **Approving lands the change** when its checks have passed.
- **Links both ways** between a proposal in the OpenSpec tab and its pull request.

## Capabilities

### New Capabilities
- `spec-review`: the specification view on a pull request, and links between it and the OpenSpec tab.
- `review-approvals`: reviews with comments tied to a place, the approval rule, and landing an approved commit.

### Modified Capabilities
- `agent-workflows`: whoever holds `reviews.approve` may decide on their own agent's work.
- `extension-contributions`: a slot for a view of an entity, and two UI nodes.
- `extension-git`: the paths that a landing changes.
- `extension-calls`: a project's extension may read from the repository's.
- `extension-runtime`: whether a person is signed in with a browser.

## Follow-ups

- Landing by itself once a running check passes.
- The same comments on lines of a file diff.
- Approval rules for other paths, such as code owners.
- Checking a change with OpenSpec's validator from the page.

## Impact

- OpenSpec 0.3.0 and Reviews 0.2.0. Pull requests needs no change.
- Forge: the slot, the nodes, changed paths, calls from projects, and the kind of sign-in. The web app draws the view.
- Configuration: OpenSpec on the monorepo itself besides the Tartan project, and a root file `approvals.cue`.
- Docs: OpenSpec, Pull requests, Repository access, Extensions, Agents, and a new page for Reviews.
