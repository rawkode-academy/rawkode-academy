## Why

[Issue 7](https://code.rawkode.dev/rawkode-academy/monorepo/-/issues/7): we want 100 Google visits a week to topic pages by 31 March 2027, from a baseline of 51. Choosing which pages to improve needs queries, impressions, clicks and positions per page. Only Google Search Console has those, and none of our tools can read it.

Nothing is built. Approving this also approves the suggested answers to the [open decisions](design.md), unless the review says otherwise. The Google service account does not need to exist to approve it.

## What Changes

- **A new Worker, `rawkode-tools-search-console`**, with no public route. It holds the Google credential and reads Search Console, read-only.
- **A new module in `rawkode-tools-mcp`**, scope `seo:read`, for operators, with two tools: `search_console_sites` and `search_console_query`. It reaches the new Worker through a service binding.
- **Sign-in is the existing one.** Nothing new to connect in Claude or ChatGPT.

## Capabilities

### New Capabilities
- `search-console-tools`: the two tools, what they take and return, and how their numbers must be described.
- `search-console-access`: who can call them, how the Worker signs in to Google, and how failures and secrets are handled.

## Not part of this

- URL inspection, sitemaps and anything that writes to Search Console. They can come later.
- A dashboard, saved reports, or storing Search Console data in Basin.
- Creating the Google Cloud project, the service account or its Search Console permission. That is [setup only David can do](design.md#setup-only-david-can-do).

## Impact

- New: `projects/rawkode.tools/search-console` (Worker, `env.cue`, tests, README).
- Changed: `projects/rawkode.tools/mcp` (a module, a service binding, README, tests).
- New secret in Infisical at `/projects/rawkode-tools/search-console`, deployed from CI on main. No new infrastructure provider, and about 15 files, well inside Tartan's file limit.
