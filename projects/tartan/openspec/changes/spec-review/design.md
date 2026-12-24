## Open decisions

Each has a suggested answer, and the rest of this change is written as if it were accepted.

| Question | Suggested | Why |
| --- | --- | --- |
| 1. Should approving also land the change? | Yes, if its checks have passed | It is one tap. If a check is still running, the approval is kept and that exact commit can land once it passes. |
| 2. Does archiving a finished change need approval? | No | Its text was approved already. The cost is that an edit slipped in while archiving isn't stopped. |
| 3. Build on today's page, or wait for the new look? | Today's page | Reviewing gets better sooner, and only colours and placement change later. |
| 4. One fixed way to write open decisions? | Yes, the table used here | OpenSpec has no format for them, and without one the page can't offer an answer. |

## Decisions

### D1 Three extensions, each with its own part

| Extension | Keeps | Shows |
| --- | --- | --- |
| Pull requests | The branch, its commits, checks and landing | The page |
| OpenSpec | Nothing | The specification view |
| Reviews | Answers, comments and approvals, each with its person, time and commit | The verdict beside the view |

They use only each other's published tools. OpenSpec asks Pull requests' `get` for the two commits and Reviews' `list` and `get` for what was said. Reviews asks Pull requests' `get` for the commit, and its `ready` and `merge` to land it.

Without Reviews the view can be read but not answered. Without OpenSpec a spec can still be approved, from its file diff.

### D2 Reviews keeps approvals, not Pull requests
Reviews already ties a decision to one commit and expires it when the branch moves. It is asked about every move of the default branch, so the rule also covers a push, Stacks and any later way to land. Pull requests would cover only itself.

### D3 The view is a place on the page
A new slot, `entity.view:<kind>`, adds a view beside an entity page's own content, chosen by a switch at the top. A contribution names path patterns, and the web shows it on a pull request that changes a matching file. The first view that matches is open to begin with.

The same convention that puts panels on an issue's page finds the entity, so Pull requests' `pull` page takes views and panels as it is.

### D4 The web reads the files
OpenSpec returns a `specReview` node with two commits and the folder. The web reads the files at both with the viewer's own permissions and compares them, as the OpenSpec tab and file diffs do today. Extensions get no access to file contents.

The comparison goes by capability, requirement heading and scenario heading:

- `ADDED`, `REMOVED` and `RENAMED` are taken from the change.
- A `MODIFIED` requirement is compared word by word with the one of that name in `openspec/specs`. If there is none, the view says so and shows the text whole.
- If the change is already on the base branch, the view also marks what this pull request edits in it.
- Whatever doesn't parse is shown as ordinary Markdown with a note. Nothing is left out.

### D5 Open decisions have one format
A table under `## Open decisions` in `design.md` with the columns Question, Suggested and Why. The number and question identify a decision. Anything else under that heading is shown as text.

### D6 A review is collected in the browser and sent once
Answers and comments wait in the viewer's browser until they are sent. The verdict is a `reviewDraft` node from Reviews. It sends them with `decide` or, without a verdict, `comment`.

- An answer is a comment on its question. Taking the suggestion is recorded in words, so the record reads by itself.
- While a decision has no answer, Approve is off. Another button takes the suggestion for the rest.
- When an answer differs from the suggestion or there is a comment, the main button is Send back, because the text has to change first. A review with only comments can still be approved from the button's menu.

The author then writes the answers into `design.md` as decisions, so the lasting record is in Git.

### D7 A comment's place is a file and a heading
A place is a path, the headings above the text and the commit it was read at. On a later commit it shows at the same headings. If they are gone, it stays in the conversation with the commit it was about.

### D8 The rule is configuration, in its own file

```cue
// approvals.cue
package tartan

extensions: "reviews.tartan.rawkode.academy": {
	version: "0.2.0"
	settings: approvals: [{
		paths: ["**/openspec/changes/**", "approvals.cue"]
		except: ["**/openspec/changes/*/tasks.md", "**/openspec/changes/archive/**"]
	}]
}
```

Every root file of the package `tartan` is evaluated together. The rule covers its own file, so taking it out needs approval, and a contradiction in another file makes the configuration invalid, which leaves the last valid one in force. The entry in `tartan.cue` moves here, because both files can't pin different versions.

Who may approve is the permission `reviews.approve`, given in `access` like any other. Owners hold it. On the monorepo nobody else is given it, which makes David the only approver.

### D9 Only a person in a browser approves
An agent's call is refused even when it acts for an owner, as Environments does for deploys. A `tt` sign-in also counts as the person today, and programs on that computer can use it. So the forge tells an extension how a person is signed in, and Reviews takes an approval only from a browser.

A person may approve their own agent's work, and an owner their own. Otherwise a forge with one owner could approve nothing. This applies only to the rule. A review without it still needs a different account.

### D10 The gate asks which files a landing changes
A gate learns the old and new commit but can't tell which files differ. `git.changed-paths` lists them. For a branch that is behind, it compares with the commit the two share, so other people's work doesn't count. A renamed file counts under both names. If the list is cut short, the rule applies.

The commit asked about is the one that was reviewed, also when a rebase or squash writes a new one.

### D11 Approving lands through Pull requests
Approving stores the approval, then calls `ready` for a draft and `merge` with the approved commit, as the person who approved. If a check hasn't passed or the changes conflict, the approval stays and the page gives the reason. Anyone who may land pull requests, also an agent, can land that commit later.

An extension can't move a branch from an event, so nothing lands by itself when a check finishes.

### D12 Two installations of OpenSpec
Pull requests belong to the repository, so OpenSpec has to be installed there to appear on them. It finds each change's root from the changed files. Its tab on a repository without its own `openspec/` lists the projects that have one.

The tab on a project shows proposals from open pull requests, which only the repository has. So a project's extension may call read tools of the repository's when the project doesn't have that extension.

## Layout

- **Computer:** the view on the left, the verdict on the right: what is missing, the button, the answers, comments, checks and who may approve.
- **Phone:** the view and the verdict are two sides of a switch at the bottom, with the main button beside the number of answers. It leads to the next open decision until all are answered.
- **Requirements** are closed to their names, except changed ones. Design decisions and tasks open one at a time.
- **After a new version** the view opens on what changed since the viewer's last review, with a way to show everything.

## Rollout

1. **Read.** The slot, the view, links both ways, and OpenSpec on the repository. Approving is still merging.
2. **Answer and approve.** Reviews 0.2.0 with places, answers and landing.
3. **Enforce.** Changed paths, then `approvals.cue`. Until then specs stay drafts, which can't land.

Each step works without the next. Removing `approvals.cue` with an approved pull request turns the rule off. If Reviews itself fails, pushes and landings are refused, except a push by somebody who administers the forge.

## Limits

- A program that controls a browser where the approver is signed in looks like them.
- Whoever runs the server can go around every rule.
- Direct edits to `openspec/specs` aren't covered, because archiving writes there.
- A comment follows its heading. A renamed requirement leaves its comments behind, in the conversation.
