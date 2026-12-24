## 1. Read

- [ ] 1.1 Slot `entity.view:<kind>` with path patterns, in the catalogue, the contributions list and the entity page's switch
- [ ] 1.2 Read the parts of a change, its requirements, scenarios and open decisions; test it on every change in this repository
- [ ] 1.3 Node `specReview`: the comparison with the base, reading order, phone layout, plain Markdown for what doesn't parse
- [ ] 1.4 A project's calls reach read tools of the repository's extension when the project has none
- [ ] 1.5 OpenSpec 0.3.0: the view, proposals from open pull requests instead of the first 50 branches, links both ways, a repository tab that lists projects
- [ ] 1.6 Install OpenSpec on the monorepo

## 2. Answer and approve

- [ ] 2.1 Tell extensions whether a person is signed in with a browser, a command line or a token
- [ ] 2.2 Places on comments, and several comments with one decision, in Reviews
- [ ] 2.3 Node `reviewDraft`: collected in the browser, sent once, kept over a reload
- [ ] 2.4 Existing comments and answers in the specification view, and what changed since the last review
- [ ] 2.5 A review for each open pull request that a rule covers, with a notice to the people who may approve
- [ ] 2.6 The permission `reviews.approve`, and approving one's own agent's work in a browser
- [ ] 2.7 Approving lands through Pull requests; test that the gate sees an approval made in the same call
- [ ] 2.8 Reviews 0.2.0, with a migration that keeps existing reviews

## 3. Enforce

- [ ] 3.1 `git.changed-paths`, also for gates, with renames, branches that are behind and long lists
- [ ] 3.2 Reviews' gate on the default branch
- [ ] 3.3 Test that another root file can't undo `approvals.cue`
- [ ] 3.4 `approvals.cue` on the monorepo

## 4. Docs and checks

- [ ] 4.1 Update the docs: OpenSpec, Pull requests, Repository access, Extensions, Agents, and a new page for Reviews with the open decisions table
- [ ] 4.2 Browser test on a computer and a phone: read, answer, comment, send back, read the new version, approve
- [ ] 4.3 End-to-end test: an owner in a browser, the same owner with `tt` and with a token, and a contributor who may land, each trying to approve and to land by pull request and by push
- [ ] 4.4 Run `scripts/e2e.sh`
