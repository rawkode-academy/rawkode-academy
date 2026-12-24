## Purpose

Let an authorised person close an issue with an explicit line in a landed
commit. Keep ordinary mentions and references to other repositories safe
to include in a pull request.

## ADDED Requirements

### Requirement: A closing line closes an issue

A new commit on the default branch SHALL close an eligible open issue
when the message's last paragraph contains an unindented line consisting
of `Closes:`, one space and one target. Targets are `#N` for the repository,
`project#N` for a listed project or a local prefix reference. Match the
keyword, project name and prefix ignoring ASCII case. The issue SHALL show
the commit and who landed it.

#### Scenario: Landed

- **GIVEN** project `tartan` participates and the person may close its issues
- **WHEN** a commit that ends with the line `Closes: tartan#12` lands on the default branch
- **THEN** issue 12 of the project `tartan` is closed

#### Scenario: The repository's own issue

- **GIVEN** the repository and a project both have an open issue 12
- **WHEN** an authorised person lands a commit ending with `Closes: #12`
- **THEN** only the repository's issue 12 closes

#### Scenario: A squash commit

- **GIVEN** an eligible pull request description ends with `Closes: WEB-1`
- **WHEN** an authorised person lands it as a squash commit ending with the same line
- **THEN** the local issue closes only when the commit lands

### Requirement: A prefix selects a listed project in this repository

Issues SHALL accept `PREFIX-N` and `path#PREFIX-N` when the optional path is
the receiving repository's exact full forge path. Resolve current and
retired prefixes there, using an unpadded N from 1 to 2147483647. The
owning project SHALL have an active Issues installation and appear in the
repository's closing configuration. A path mismatch SHALL cause no remote
lookup and no local fallback.

#### Scenario: Two repositories use the same prefix

- **GIVEN** `acme/store` and `other/wiki` both have `WEB-1` and the person may close either
- **WHEN** they land `Closes: WEB-1` in `acme/store` with its owning project enabled
- **THEN** only Store's issue 1 closes

#### Scenario: The full local path

- **GIVEN** project `site` in `acme/team/store` participates and changed its prefix from `WEB` to `SITE`
- **WHEN** an authorised person lands `Closes: acme/team/store#WEB-1` there
- **THEN** the issue now displayed as `SITE-1` closes

#### Scenario: A foreign path has the same suffix

- **GIVEN** the person may manage issues in both repositories and each has `WEB-1`
- **WHEN** a commit in `acme/store` ends with `Closes: other/wiki#WEB-1`
- **THEN** neither issue closes and Issues makes no request to `other/wiki`

#### Scenario: A key cannot be resolved

- **WHEN** a line names an unknown or disabled prefix owner, a malformed path such as `other//wiki#WEB-1`, `WEB-01`, `WEB-0` or `WEB-2147483648`
- **THEN** the line closes nothing, even if the repository has an issue with the same digits

### Requirement: Nothing else closes an issue

Other text, including a mention rendered as a link, SHALL have no effect.
A line that names a closed or missing issue, another repository or a project
that isn't listed SHALL close nothing.

#### Scenario: A quoted example

- **WHEN** a message says “Fixes #12” or “Fixes WEB-1”, quotes or indents a closing line, lists `Closes: WEB-1, WEB-2` or puts the line before a later paragraph
- **THEN** nothing is closed

#### Scenario: A reference in a review

- **WHEN** a review comment says `Closes: WEB-1` but the landed commit contains no closing line
- **THEN** the link can be followed and the issue remains open

#### Scenario: Another repository

- **WHEN** a message ends with `Closes: rawkode/dern#57`
- **THEN** nothing is closed

#### Scenario: Not turned on

- **WHEN** a commit says `Closes: WEB-1` and the closing configuration doesn't list the project that owns `WEB`
- **THEN** nothing is closed

### Requirement: The person must be allowed to close it

Issues SHALL close an issue only if the person who pushed or landed the
commit may close that issue by hand at that time. Creating the default
branch, an import, and a push by a build or by an unknown or untrusted
pusher SHALL close nothing.

#### Scenario: May land, may not manage issues

- **WHEN** somebody with `pulls.land` but no right to close the issue lands `Closes: WEB-1`
- **THEN** the issue stays open, and Issues' page says why

### Requirement: One installation reads the push

Only the repository's own installation of Issues SHALL receive the push
and read its commits, with the existing event and Git interface.

#### Scenario: A push to the monorepo

- **WHEN** somebody pushes a commit without a closing line
- **THEN** no project's Issues is started

### Requirement: Bounded and not lost

Issues SHALL read at most 500 commits of a push. If there are more, it
SHALL close nothing and say so on its page. It SHALL store the closing
lines before it acts on them, handle them in parts that fit the limits of a
call, and continue after an interruption. A line that finally fails SHALL
be shown on the page.

#### Scenario: 501 commits

- **WHEN** a push brings 501 commits
- **THEN** nothing is closed, and the page names the push

#### Scenario: 257 closing lines

- **WHEN** a push names 257 issues and a call is interrupted
- **THEN** each issue is closed once

### Requirement: Closing happens once

Issues SHALL identify a target by repository, installation and integer
number. Store that target before dispatch and keep it on retry. The same
commit SHALL close it at most once across all spellings and push deliveries.
Redelivering a completed push SHALL have no effect.
A new commit ID after a rebase SHALL count as a new commit.

#### Scenario: A commit repeats one issue in several forms

- **GIVEN** the enabled project `site` in `acme/store` owns `WEB` and now uses `SITE`
- **WHEN** a commit's last paragraph has separate closing lines for `site#1`, `WEB-1`, `SITE-1` and `acme/store#SITE-1`
- **THEN** issue 1 in `site` records one close with the commit and person
- **AND** the repository's own issue 1 stays open

#### Scenario: A retry after a prefix change

- **GIVEN** the repository stored the target of `Closes: WEB-1` before an interruption
- **WHEN** the prefix changes and the push is retried
- **THEN** only the original project and number are eligible and a revoked permission or withdrawn opt-in prevents the close

#### Scenario: Reopened

- **WHEN** somebody reopens the issue and the same commit lands again
- **THEN** the issue stays open
