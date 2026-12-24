## Purpose

Let readers follow an issue key in Markdown even when several repositories
use the same prefix and number. Resolve each link with the reader's access.

## ADDED Requirements

### Requirement: A reference selects one repository and one issue

Tartan SHALL resolve `PREFIX-N` in the repository that owns the text and
`path#PREFIX-N` only at the full repository path on the same forge. A current
or retired prefix SHALL select its owning project there. N is its unpadded
issue number from 1 to 2147483647. Tartan SHALL use the existing numeric
issue URL or leave the whole reference unlinked, with no fallback.

#### Scenario: Two repositories each have WEB-1

- **GIVEN** `acme/store` assigned `WEB` to project `site` and `other/wiki` assigned it to `docs`, each with issue 1
- **WHEN** a reader with access to both sees `WEB-1`, `acme/store#WEB-1` and `other/wiki#WEB-1` in a comment on Store's API project
- **THEN** the first two link to `/acme/store/-/p/site/x/issues.tartan.rawkode.academy/1`
- **AND** the third links to `/other/wiki/-/p/docs/x/issues.tartan.rawkode.academy/1`

#### Scenario: The pull request comes from another repository

- **WHEN** a pull request in `acme/store` from a branch in `other/wiki` mentions `WEB-1` in its description
- **THEN** the link uses the prefix owner in `acme/store`, regardless of the branch's origin or the reader's selected project

#### Scenario: A nested path and a retired prefix

- **GIVEN** `acme/team/store` renamed `WEB` to `SITE` and closed issue 1
- **WHEN** a reader follows `acme/team/store#WEB-1` and `acme/team/store#SITE-1`
- **THEN** both links reach the same closed issue, with the original spelling preserved in each link

#### Scenario: Only the local issue exists

- **GIVEN** the current repository has `WEB-1`
- **WHEN** `other/wiki#WEB-1` names a missing repository, a missing project installation, an unknown prefix or a missing issue
- **THEN** the whole reference stays plain text, including its `WEB-1` suffix

### Requirement: Only the reader's access permits a link

The forge SHALL check each destination with the reader's normal repository,
token and issue read permissions before returning a link. For a reader
without access, rendering SHALL reveal no more than the original text.
Tartan SHALL NOT share a resolved link between readers or bypass the normal
access check when the link is opened.

#### Scenario: A public comment mentions a private repository

- **GIVEN** the author and a teammate can read private `other/wiki` and an anonymous visitor cannot
- **WHEN** they view the same public comment mentioning `other/wiki#WEB-1`
- **THEN** the teammate gets a link and the visitor sees the same plain text as for a nonexistent target
- **AND** the visitor receives no resolved URL, project name, title, status or preview

#### Scenario: Access changes

- **WHEN** a reader loses access to a target and follows a previously resolved link
- **THEN** the normal destination access check denies the read and a fresh render leaves the reference unlinked

### Requirement: Link whole references in Markdown prose

Tartan SHALL link complete references with uppercase prefixes in rendered
repository Markdown, including issue and pull request descriptions, comments
and review discussions. It SHALL preserve the authored text and surrounding
punctuation. It SHALL skip code, links, images, URLs and HTML attributes.
Rendering SHALL NOT change stored text, close issues or emit write events.

#### Scenario: Repeated references and punctuation

- **WHEN** a README, issue comment or pull request contains the sentence “See (WEB-1), then other/wiki#WEB-1. Revisit WEB-1.”
- **THEN** all three readable references are links, with the parentheses, comma and full stops outside the links
- **AND** opening the editor still shows the exact original source

#### Scenario: Existing markup

- **WHEN** a key appears in inline or fenced code, an existing link's text or destination, an image description or a URL fragment
- **THEN** Tartan creates no additional link and makes no lookup for those occurrences

#### Scenario: Invalid or unrelated text

- **WHEN** text contains `web-1`, `WEB-01`, `WEB-0`, `WEB-2147483648`, `WEB-1-extra`, `bad//repo#WEB-1`, `#1`, `site#1` or `acme/store#1`
- **THEN** none of these tokens or their substrings become project issue links

#### Scenario: A mention in a pull request

- **WHEN** a reviewer writes “Fixes other/wiki#WEB-1” in a comment
- **THEN** an authorised reader can follow the link and both repositories' issues keep their state
