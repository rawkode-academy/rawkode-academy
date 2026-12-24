## Why

A commit that fixes an issue should close it when it lands, without somebody doing that by hand.

Two repositories can both have a `WEB-1`. A pull request might discuss both
issues, and its description can become a squash commit. The person landing
it needs a deliberate way to close one without touching the other.

## What Changes

An explicit line in the last paragraph of a commit closes an issue when
the commit lands on the default branch. Suppose `acme/store` gives its
`site` project the prefix `WEB`.

| Last line of the commit | Result in `acme/store` |
| --- | --- |
| `Closes: WEB-1` | Close issue 1 in `site` |
| `Closes: acme/store#WEB-1` | Close the same issue |
| `Closes: site#1` | Close the same issue by project name |
| `Closes: #1` | Close the repository's own issue 1 |
| `Closes: other/wiki#WEB-1` | Leave both repositories' issues alone |
| `Fixes WEB-1` in a sentence | Leave the issue alone |

The repository's `tartan.cue` still decides which projects participate.
The person who lands the commit must be allowed to close the target by
hand. Multiple spellings of one issue count once.

## Capabilities

### New Capabilities

- `issues-closed-by-commits` defines the closing line, target, permissions
  and retry behaviour.

## Not part of this

- Reopening an issue when a commit is reverted.
- Closing issues in other repositories. A qualified reference to another
  repository can still be a link in Markdown.

## Impact

The repository's own Issues installation reads the existing push event and
Git interface. The forge supports repository-only subscriptions and checks
the person's permission in the destination project. Prefix lookup uses the
reservations from [the issue prefix change](../project-issue-prefixes/proposal.md).
The numeric forms work without a configured prefix. Rollout needs a forge
restart, a new Issues version and updates to the Issues and Extensions guides.
